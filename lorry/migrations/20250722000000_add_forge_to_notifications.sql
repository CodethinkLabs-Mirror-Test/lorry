-- Add forge column to notifications table to support per-forge alerting
-- This will store the hostname of the forge (e.g., 'github.com', 'gitlab.example.com')
ALTER TABLE notifications ADD COLUMN forge TEXT;